"""Mutation checks on real Lean terms and the production review register.

Each fixture compiles from source in a new temporary directory. External versions
stay fixed here. The empty context omits their pins only in this synthetic test.
"""

from pathlib import Path
import sys
import unittest

from test_inventory import compile_source, rows

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from register.core import closure, evidence_fingerprint, semantic_fingerprint


SOURCE = """module
public section
namespace Example

class Weight (α : Type) where
  amount : α → Nat

instance natural : Weight Nat := ⟨fun n => n⟩
def quorum (selected total : Nat) : Prop := 3 * selected > 2 * total

inductive Approved (s t : Nat) : Prop where
  | intro (votes : quorum (Weight.amount s) t) (bound : s ≤ t) (cap : t ≤ 1024)

theorem bounded (s t : Nat) (h : Approved s t) : s ≤ t := by
  cases h with | intro _ bound _ => exact bound

theorem checked (s t : Nat) (h : Approved s t) : s ≤ t := by
  exact bounded s t h

end Example
"""

ROOT = "Example.checked"


class TestSemantics(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.base = rows(compile_source(SOURCE))

    def edit(self, old: str, new: str) -> dict:
        self.assertEqual(SOURCE.count(old), 1)
        changed = rows(compile_source(SOURCE.replace(old, new)))
        # Every edit leaves the immediate theorem type and assumptions intact.
        for field in ("type", "sha256", "axioms"):
            self.assertEqual(self.base[ROOT][field], changed[ROOT][field], field)
        return changed

    def check_stale(self, old: str, new: str, dependency: str):
        changed = self.edit(old, new)
        self.assertIn(dependency, closure(self.base, [ROOT]))
        self.assertNotEqual(self.base[dependency]["sha256"], changed[dependency]["sha256"])
        self.assertEqual(self.base[ROOT]["proofSha256"], changed[ROOT]["proofSha256"])
        self.assertNotEqual(
            semantic_fingerprint(self.base, [ROOT], {}),
            semantic_fingerprint(changed, [ROOT], {}),
        )

    def test_quorum_boundary(self):
        self.assertNotIn("Example.quorum", self.base[ROOT]["typeDeps"])
        self.check_stale("selected > 2", "selected ≥ 2", "Example.quorum")

    def test_inferred_instance(self):
        self.assertIn("Example.natural", self.base["Example.Approved.intro"]["typeDeps"])
        self.check_stale("fun n => n", "fun n => n + 1", "Example.natural")

    def test_inductive_constructor(self):
        self.assertIn("Example.Approved.intro", self.base["Example.Approved"]["valueDeps"])
        self.check_stale("t ≤ 1024", "t ≤ 2048", "Example.Approved.intro")

    def test_proof_edit_only(self):
        changed = self.edit("exact bounded s t h", "cases h with | intro _ ok _ => exact ok")
        self.assertIn("Example.bounded", closure(self.base, [ROOT], proofs=True))
        self.assertNotIn("Example.bounded", closure(self.base, [ROOT]))
        self.assertNotIn("Example.bounded", closure(changed, [ROOT], proofs=True))
        self.assertNotEqual(self.base[ROOT]["proofSha256"], changed[ROOT]["proofSha256"])
        self.assertEqual(
            semantic_fingerprint(self.base, [ROOT], {}),
            semantic_fingerprint(changed, [ROOT], {}),
        )
        self.assertNotEqual(
            evidence_fingerprint(self.base, [ROOT], {}),
            evidence_fingerprint(changed, [ROOT], {}),
        )

    def test_added_axiom_in_helper(self):
        # Change just the proof of bounded, a lemma outside the statement graph.
        # The caller has exactly the same proof term but inherits a new axiom.
        changed = rows(compile_source(SOURCE.replace(
            "cases h with", "apply Classical.choice\n  constructor\n  cases h with"
        )))
        for field in ("sha256", "proofSha256"):
            self.assertEqual(self.base[ROOT][field], changed[ROOT][field])
        self.assertNotIn("Classical.choice", self.base[ROOT]["axioms"])
        self.assertIn("Classical.choice", changed[ROOT]["axioms"])
        self.assertNotEqual(
            semantic_fingerprint(self.base, [ROOT], {}),
            semantic_fingerprint(changed, [ROOT], {}),
        )


if __name__ == "__main__":
    unittest.main()
